      * PROCEDURE DIVISION sections (issue #3): PERFORM of a section runs
      * all of its paragraphs; sections fall through like paragraphs.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. SECTIONS.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 N PIC 9 VALUE 0.
       PROCEDURE DIVISION.
       MAIN SECTION.
           PERFORM WORK
           PERFORM WORK
           PERFORM P2 THRU EMPTY-S
           DISPLAY "N " N
           GO TO FIN.
       WORK SECTION.
           DISPLAY "work start".
       P1.
           ADD 1 TO N
           DISPLAY "p1".
       P2.
           DISPLAY "p2".
       EMPTY-S SECTION.
       E1.
           DISPLAY "e1".
       FIN SECTION.
           DISPLAY "fin"
           STOP RUN.
