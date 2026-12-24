       IDENTIFICATION DIVISION.
       PROGRAM-ID. GOTOS.
      * GO TOs that no nesting of IFs and loops can express: two
      * paragraphs that loop through each other, entered in the middle.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 N PIC 9(4) VALUE 0.
       PROCEDURE DIVISION.
       START-UP.
           IF N = 0 GO TO B-PARA END-IF.
       A-PARA.
           ADD 1 TO N.
           DISPLAY "A " N.
           IF N > 6 GO TO D-PARA END-IF.
       B-PARA.
           ADD 1 TO N.
           DISPLAY "B " N.
           IF N < 9 GO TO A-PARA END-IF.
       D-PARA.
           DISPLAY "DONE " N.
           STOP RUN.
