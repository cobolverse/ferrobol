      * RECORD IS VARYING ... DEPENDING ON (issue #27, F20): each record
      * is as long as the DEPENDING ON item says, after a 4-byte length as
      * GnuCOBOL writes it; a READ sets the item. A record longer than the
      * record area is cut.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. RECVARY.
       ENVIRONMENT DIVISION.
       INPUT-OUTPUT SECTION.
       FILE-CONTROL.
           SELECT F1 ASSIGN TO "recvary.dat"
               ORGANIZATION IS SEQUENTIAL.
           SELECT F2 ASSIGN TO "recvary.dat"
               ORGANIZATION IS SEQUENTIAL.
       DATA DIVISION.
       FILE SECTION.
       FD F1 RECORD IS VARYING IN SIZE FROM 1 TO 9 CHARACTERS
           DEPENDING ON N.
       01 R1 PIC X(9).
       FD F2 RECORD IS VARYING IN SIZE FROM 1 TO 4 CHARACTERS
           DEPENDING ON M.
       01 R2 PIC X(4).
       WORKING-STORAGE SECTION.
       01 N PIC 99.
       01 M PIC 9V9.
       01 EOF PIC 9 VALUE 0.
       PROCEDURE DIVISION.
           OPEN OUTPUT F1.
           MOVE 3 TO N. MOVE "ABC" TO R1. WRITE R1.
           MOVE 6 TO N. MOVE "DEFGHI" TO R1. WRITE R1.
           MOVE 1 TO N. MOVE "JKLMNOPQR" TO R1. WRITE R1.
           CLOSE F1.
           OPEN INPUT F1.
           PERFORM UNTIL EOF = 1
               READ F1 AT END MOVE 1 TO EOF
                   NOT AT END DISPLAY N " [" R1(1:N) "]"
               END-READ
           END-PERFORM
           CLOSE F1.
           MOVE 0 TO EOF.
           OPEN INPUT F2.
           PERFORM UNTIL EOF = 1
               READ F2 AT END MOVE 1 TO EOF
                   NOT AT END DISPLAY M " [" R2(1:1) "]"
               END-READ
           END-PERFORM
           CLOSE F2.
           STOP RUN.
